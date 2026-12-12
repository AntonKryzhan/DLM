/* Native application runtime: values have no per-element dynamic headers. */
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <math.h>
#include <limits.h>
#include <float.h>
#include <stdatomic.h>
#include <setjmp.h>
#if defined(__MINGW32__) && defined(__x86_64__) && defined(__GNUC__) && !defined(__clang__)
/* MinGW-w64 x64 SEH longjmp needs the establisher frame, not the current
   stack pointer; some setjmp.h revisions use the latter and can crash. */
#undef setjmp
#define setjmp(buf) _setjmp((buf), __builtin_frame_address(0))
#endif
#include <inttypes.h>
#include <locale.h>
#include <fenv.h>
#if defined(__x86_64__) || defined(_M_X64)
#include <immintrin.h>
#endif
#if defined(_WIN32)
#define DN_EXPORT __declspec(dllexport)
#define DN_TLS _Thread_local
#else
#define DN_EXPORT __attribute__((visibility("default")))
#define DN_TLS _Thread_local
#endif
_Static_assert(sizeof(void*)==8,"native profile requires a 64-bit target");
_Static_assert(CHAR_BIT==8 && sizeof(float)==4 && sizeof(double)==8,"native IEEE scalar ABI");
_Static_assert(FLT_RADIX==2 && FLT_MANT_DIG==24 && DBL_MANT_DIG==53,"native IEEE scalar format");
_Static_assert(ATOMIC_BOOL_LOCK_FREE==2 && ATOMIC_INT_LOCK_FREE==2 && ATOMIC_LLONG_LOCK_FREE==2,"native x64 atomic profile requires lock-free 32/64-bit integers");
_Static_assert(INT64_MIN==(-INT64_MAX-1),"native two's complement profile");
typedef struct dn_utf8 { const uint8_t *data; size_t len; } dn_utf8;
typedef void (*dn_raw_fn_ptr)(void);
_Static_assert(sizeof(dn_raw_fn_ptr)==8 && _Alignof(dn_raw_fn_ptr)==8,"native function pointer ABI");
typedef struct dn_mem dn_mem;
typedef volatile struct dn_boundary dn_boundary;
struct dn_mem {dn_mem *prev,*next;dn_boundary *scope;size_t bytes,alignment;void *raw;void(*finalize)(void*);max_align_t align;};
struct dn_boundary {jmp_buf *jump;dn_boundary *previous;dn_mem *allocations;void *foreign_marker;fenv_t fp;int fp_saved;};
static DN_TLS dn_boundary *dn_current;
static DN_TLS void *dn_foreign_context;
static DN_TLS void (*dn_foreign_unwind)(void*);
static DN_TLS const char *dn_error;
static DN_TLS uint64_t dn_allocations,dn_frees;
static _Atomic uint64_t dn_live_allocations,dn_active_calls;
static _Atomic unsigned dn_runtime_state=1;
#ifndef DN_RUNTIME_CLOSE
#define DN_RUNTIME_CLOSE 0
#endif
static void (*dn_runtime_close)(void)=DN_RUNTIME_CLOSE;
DN_EXPORT uint64_t dlm_native_live_allocations(void){return atomic_load_explicit(&dn_live_allocations,memory_order_acquire);}
DN_EXPORT bool dlm_native_runtime_init(void){unsigned expected=0;if(atomic_compare_exchange_strong_explicit(&dn_runtime_state,&expected,1,memory_order_acq_rel,memory_order_acquire)||expected==1){dn_error=NULL;return true;}dn_error="runtime is shutting down";return false;}
DN_EXPORT bool dlm_native_runtime_shutdown(void){
 if(atomic_load_explicit(&dn_active_calls,memory_order_acquire)||atomic_load_explicit(&dn_live_allocations,memory_order_acquire)){dn_error="runtime still has active calls or live resources";return false;}
 unsigned expected=1;if(!atomic_compare_exchange_strong_explicit(&dn_runtime_state,&expected,2,memory_order_acq_rel,memory_order_acquire)){if(expected==0){dn_error=NULL;return true;}dn_error="runtime is shutting down";return false;}
 if(atomic_load_explicit(&dn_active_calls,memory_order_acquire)||atomic_load_explicit(&dn_live_allocations,memory_order_acquire)){atomic_store_explicit(&dn_runtime_state,1,memory_order_release);dn_error="runtime still has active calls or live resources";return false;}
 if(dn_runtime_close)dn_runtime_close();atomic_store_explicit(&dn_runtime_state,0,memory_order_release);dn_error=NULL;return true;
}
static bool dn_enter(void){atomic_fetch_add_explicit(&dn_active_calls,1,memory_order_acq_rel);if(atomic_load_explicit(&dn_runtime_state,memory_order_acquire)==1)return true;atomic_fetch_sub_explicit(&dn_active_calls,1,memory_order_release);dn_error="runtime is closed";return false;}
static void dn_leave(void){atomic_fetch_sub_explicit(&dn_active_calls,1,memory_order_release);}
DN_EXPORT const char *dlm_native_last_error(void){return dn_error;}
DN_EXPORT void dlm_native_clear_error(void){dn_error=NULL;}
DN_EXPORT uint32_t dlm_native_abi_version(void){return 1;}
DN_EXPORT uint64_t dlm_native_allocations(void){return dn_allocations;}
DN_EXPORT uint64_t dlm_native_frees(void){return dn_frees;}
static void dn_fp_default(void){fesetenv(FE_DFL_ENV);
#if defined(__x86_64__) || defined(_M_X64)
_mm_setcsr((_mm_getcsr()&~0xe040U)|0x1f80U);
#endif
}
static void dn_fp_begin(dn_boundary *b){fegetenv((fenv_t*)(void*)&b->fp);b->fp_saved=1;dn_fp_default();}
static void dn_unlink(dn_mem *m){if(!m->scope)return;if(m->prev)m->prev->next=m->next;else m->scope->allocations=m->next;if(m->next)m->next->prev=m->prev;m->scope=NULL;m->prev=m->next=NULL;}
static void dn_link(dn_mem *m,dn_boundary *b){m->scope=b;m->prev=NULL;m->next=b?b->allocations:NULL;if(m->next)m->next->prev=m;if(b)b->allocations=m;}
static void dn_boundary_end(dn_boundary *b,int failed){while(b->allocations){dn_mem *m=b->allocations;dn_unlink(m);if(failed){if(m->finalize)m->finalize(m+1);free(m->raw);dn_frees++;atomic_fetch_sub_explicit(&dn_live_allocations,1,memory_order_release);}else dn_link(m,b->previous);}dn_current=b->previous;if(b->fp_saved)fesetenv((const fenv_t*)(const void*)&b->fp);}
static _Noreturn void dn_raise(void){if(dn_foreign_unwind)dn_foreign_unwind(dn_current?dn_current->foreign_marker:NULL);if(dn_current)longjmp(*dn_current->jump,1);fprintf(stderr,"DLM native error: %s\n",dn_error?dn_error:"unknown failure");abort();}
static _Noreturn void dn_fail(const char *s){dn_error=s;dn_raise();}
static size_t dn_size(size_t n,size_t s){if(s&&n>SIZE_MAX/s)dn_fail("allocation size overflow");return n*s;}
static void *dn_allocate_aligned(size_t n,size_t a){if(a<_Alignof(dn_mem))a=_Alignof(dn_mem);if(n>SIZE_MAX-sizeof(dn_mem)-(a-1))dn_fail("allocation size overflow");void *raw=calloc(1,sizeof(dn_mem)+n+a-1);if(!raw)dn_fail("out of memory");uintptr_t p=((uintptr_t)raw+sizeof(dn_mem)+a-1)&~(uintptr_t)(a-1);dn_mem *m=(dn_mem*)p-1;m->raw=raw;m->bytes=n;m->alignment=a;dn_link(m,dn_current);dn_allocations++;atomic_fetch_add_explicit(&dn_live_allocations,1,memory_order_relaxed);return (void*)p;}
static void *dn_allocate(size_t n){return dn_allocate_aligned(n,_Alignof(max_align_t));}
static void dn_deallocate(void *p){if(p){dn_mem *m=(dn_mem*)p-1;dn_unlink(m);free(m->raw);dn_frees++;atomic_fetch_sub_explicit(&dn_live_allocations,1,memory_order_release);}}
static void dn_detach(void *p){if(p)dn_unlink((dn_mem*)p-1);}
static void dn_adopt(void *p){if(p&&dn_current){dn_mem *m=(dn_mem*)p-1;dn_unlink(m);dn_link(m,dn_current);}}
static void *dn_nonnull(void *p){if(!p)dn_fail("null pointer");return p;}
static void *dn_offset(void *p,size_t count,size_t stride){uintptr_t a=(uintptr_t)p;size_t n=dn_size(count,stride);if(!p||n>UINTPTR_MAX-a)dn_fail("pointer offset overflow");return (void*)(a+n);}
static size_t dn_index(size_t i,size_t n){if(i>=n)dn_fail("index out of bounds");return i;}
static void dn_range(size_t off,size_t count,size_t n){if(off>n||count>n-off)dn_fail("range out of bounds");}
static void dn_aligned(const void *p,size_t a){if((uintptr_t)p&(a-1))dn_fail("misaligned vector access");}
static uint32_t dn_f32_bits(float x){uint32_t b;memcpy(&b,&x,4);return b;}
static uint64_t dn_f64_bits(double x){uint64_t b;memcpy(&b,&x,8);return b;}
static float dn_f32_from_bits(uint32_t b){float x;memcpy(&x,&b,4);return x;}
static double dn_f64_from_bits(uint64_t b){double x;memcpy(&x,&b,8);return x;}
static double dn_parse_decimal(const uint8_t *bytes,size_t len,bool single) {
    if (!len || len>16777216) return NAN;
    for (size_t i=0;i<len;i++) {
        uint8_t c=bytes[i];
        if ((c<'0'||c>'9') && c!='+' && c!='-' && c!='.' && c!='e' && c!='E') return NAN;
    }
    char *text=malloc(len+1);
    if (!text) return NAN;
    memcpy(text,bytes,len);
    text[len]=0;
    char *end=text;
    double value=NAN;
#ifdef _WIN32
    _locale_t locale=_create_locale(LC_NUMERIC,"C");
    if (locale) {
        value=single?(double)_strtof_l(text,&end,locale):_strtod_l(text,&end,locale);
        _free_locale(locale);
    }
#else
    locale_t locale=newlocale(LC_NUMERIC_MASK,"C",(locale_t)0);
    if (locale) {
        locale_t previous=uselocale(locale);
        if (previous) {
            value=single?(double)strtof(text,&end):strtod(text,&end);
            uselocale(previous);
        }
        freelocale(locale);
    }
#endif
    if (end!=text+len) value=NAN;
    free(text);
    return value;
}
static uint64_t dn_binary_read(const uint8_t *p,size_t len,size_t off,size_t size,int big){dn_range(off,size,len);uint64_t n=0;for(size_t i=0;i<size;i++)n|=(uint64_t)p[off+i]<<(8*(big?size-1-i:i));return n;}
static void dn_binary_write(uint8_t *p,size_t len,size_t off,size_t size,uint64_t n,int big){dn_range(off,size,len);for(size_t i=0;i<size;i++)p[off+i]=(uint8_t)(n>>(8*(big?size-1-i:i)));}
static void dn_assert(bool c){if(!c)dn_fail("assertion failed");}
#if defined(__x86_64__) || defined(_M_X64)
#include <immintrin.h>
#define DN_X86 1
#else
#define DN_X86 0
#endif
#ifndef DN_CPU_PROFILE
#define DN_CPU_PROFILE 0
#endif
static int dn_cpu_profile(void){
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
    if(DN_CPU_PROFILE==1)return 1;
    if(DN_CPU_PROFILE==2)return 2;
    static _Atomic int cached;
    int p=atomic_load_explicit(&cached,memory_order_relaxed);
    if(p)return p;
    /* CPU feature tables are initialized by the compiler's startup code.
       Cache the profile once; no CPUID or initialization in the hot path. */
    p=DN_CPU_PROFILE!=3 && __builtin_cpu_supports("avx512f")?4:
        __builtin_cpu_supports("avx2")?3:2;
    atomic_store_explicit(&cached,p,memory_order_relaxed);
    return p;
#else
    return 1;
#endif
}
DN_EXPORT int dlm_native_cpu_profile(void){return dn_cpu_profile();}
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
__attribute__((target("sse2"))) static void dn_simd_f32_sse(float *o,const float*a,const float*b,size_t n,int op){size_t i=0;for(;i+4<=n;i+=4){__m128 x=_mm_loadu_ps(a+i),y=_mm_loadu_ps(b+i);_mm_storeu_ps(o+i,op==0?_mm_add_ps(x,y):op==1?_mm_mul_ps(x,y):_mm_sub_ps(x,y));}for(;i<n;i++)o[i]=op==0?a[i]+b[i]:op==1?a[i]*b[i]:a[i]-b[i];}
__attribute__((target("sse2"))) static void dn_simd_f64_sse(double *o,const double*a,const double*b,size_t n,int op){size_t i=0;for(;i+2<=n;i+=2){__m128d x=_mm_loadu_pd(a+i),y=_mm_loadu_pd(b+i);_mm_storeu_pd(o+i,op==0?_mm_add_pd(x,y):op==1?_mm_mul_pd(x,y):_mm_sub_pd(x,y));}for(;i<n;i++)o[i]=op==0?a[i]+b[i]:op==1?a[i]*b[i]:a[i]-b[i];}
__attribute__((target("avx2"))) static void dn_simd_f32_avx(float *o,const float*a,const float*b,size_t n,int op){size_t i=0;for(;i+8<=n;i+=8){__m256 x=_mm256_loadu_ps(a+i),y=_mm256_loadu_ps(b+i);_mm256_storeu_ps(o+i,op==0?_mm256_add_ps(x,y):op==1?_mm256_mul_ps(x,y):_mm256_sub_ps(x,y));}dn_simd_f32_sse(o+i,a+i,b+i,n-i,op);}
__attribute__((target("avx2"))) static void dn_simd_f64_avx(double *o,const double*a,const double*b,size_t n,int op){size_t i=0;for(;i+4<=n;i+=4){__m256d x=_mm256_loadu_pd(a+i),y=_mm256_loadu_pd(b+i);_mm256_storeu_pd(o+i,op==0?_mm256_add_pd(x,y):op==1?_mm256_mul_pd(x,y):_mm256_sub_pd(x,y));}dn_simd_f64_sse(o+i,a+i,b+i,n-i,op);}
__attribute__((target("avx512f"))) static void dn_simd_f32_avx512(float *o,const float*a,const float*b,size_t n,int op){size_t i=0;for(;i+16<=n;i+=16){__m512 x=_mm512_loadu_ps(a+i),y=_mm512_loadu_ps(b+i);_mm512_storeu_ps(o+i,op==0?_mm512_add_ps(x,y):op==1?_mm512_mul_ps(x,y):_mm512_sub_ps(x,y));}if(__builtin_cpu_supports("avx2"))dn_simd_f32_avx(o+i,a+i,b+i,n-i,op);else dn_simd_f32_sse(o+i,a+i,b+i,n-i,op);}
__attribute__((target("avx512f"))) static void dn_simd_f64_avx512(double *o,const double*a,const double*b,size_t n,int op){size_t i=0;for(;i+8<=n;i+=8){__m512d x=_mm512_loadu_pd(a+i),y=_mm512_loadu_pd(b+i);_mm512_storeu_pd(o+i,op==0?_mm512_add_pd(x,y):op==1?_mm512_mul_pd(x,y):_mm512_sub_pd(x,y));}if(__builtin_cpu_supports("avx2"))dn_simd_f64_avx(o+i,a+i,b+i,n-i,op);else dn_simd_f64_sse(o+i,a+i,b+i,n-i,op);}
#endif
static void dn_simd_f32(float *o,const float*a,const float*b,size_t n,int op){
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
    int p=dn_cpu_profile();if(p==4){dn_simd_f32_avx512(o,a,b,n,op);return;}if(p==3){dn_simd_f32_avx(o,a,b,n,op);return;}if(p==2){dn_simd_f32_sse(o,a,b,n,op);return;}
#endif
    for(size_t i=0;i<n;i++)o[i]=op==0?a[i]+b[i]:op==1?a[i]*b[i]:a[i]-b[i];
}
static void dn_simd_f64(double *o,const double*a,const double*b,size_t n,int op){
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
    int p=dn_cpu_profile();if(p==4){dn_simd_f64_avx512(o,a,b,n,op);return;}if(p==3){dn_simd_f64_avx(o,a,b,n,op);return;}if(p==2){dn_simd_f64_sse(o,a,b,n,op);return;}
#endif
    for(size_t i=0;i<n;i++)o[i]=op==0?a[i]+b[i]:op==1?a[i]*b[i]:a[i]-b[i];
}

/* DSP reductions use four fixed accumulators on every CPU profile. */
static double dn_dsp_reduce4_scalar(const double *a,const double *b,size_t n,int op){
    double s[4]={0};
    for(size_t i=0;i<n;i++){
        double x=a[i];
        if(op==1)x*=b[i];
        else if(op==2)x*=b[i]+b[2*n-i];
        s[i&3]+=x;
    }
    return ((s[0]+s[1])+s[2])+s[3];
}
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
__attribute__((target("sse2"))) static double dn_dsp_reduce4_sse(const double *a,const double *b,size_t n,int op){
    __m128d s0=_mm_setzero_pd(),s1=_mm_setzero_pd();
    size_t i=0;
    for(;n-i>=4;i+=4){
        __m128d x0=_mm_loadu_pd(a+i),x1=_mm_loadu_pd(a+i+2);
        if(op==1){
            x0=_mm_mul_pd(x0,_mm_loadu_pd(b+i));x1=_mm_mul_pd(x1,_mm_loadu_pd(b+i+2));
        }else if(op==2){
            __m128d r0=_mm_loadu_pd(b+2*n-i-1),r1=_mm_loadu_pd(b+2*n-i-3);
            x0=_mm_mul_pd(x0,_mm_add_pd(_mm_loadu_pd(b+i),_mm_shuffle_pd(r0,r0,1)));
            x1=_mm_mul_pd(x1,_mm_add_pd(_mm_loadu_pd(b+i+2),_mm_shuffle_pd(r1,r1,1)));
        }
        s0=_mm_add_pd(s0,x0);s1=_mm_add_pd(s1,x1);
    }
    double s[4];_mm_storeu_pd(s,s0);_mm_storeu_pd(s+2,s1);
    for(;i<n;i++){
        double x=a[i];if(op==1)x*=b[i];else if(op==2)x*=b[i]+b[2*n-i];
        s[i&3]+=x;
    }
    return ((s[0]+s[1])+s[2])+s[3];
}
__attribute__((target("avx2"))) static double dn_dsp_reduce4_avx(const double *a,const double *b,size_t n,int op){
    __m256d sum=_mm256_setzero_pd();size_t i=0;
    for(;n-i>=4;i+=4){
        __m256d x=_mm256_loadu_pd(a+i);
        if(op==1)x=_mm256_mul_pd(x,_mm256_loadu_pd(b+i));
        else if(op==2){
            __m256d r=_mm256_permute4x64_pd(_mm256_loadu_pd(b+2*n-i-3),0x1b);
            x=_mm256_mul_pd(x,_mm256_add_pd(_mm256_loadu_pd(b+i),r));
        }
        sum=_mm256_add_pd(sum,x);
    }
    double s[4];_mm256_storeu_pd(s,sum);
    for(;i<n;i++){
        double x=a[i];if(op==1)x*=b[i];else if(op==2)x*=b[i]+b[2*n-i];
        s[i&3]+=x;
    }
    return ((s[0]+s[1])+s[2])+s[3];
}
#endif
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
__attribute__((target("avx512f"))) static double dn_dsp_reduce4_avx512(const double *a,const double *b,size_t n,int op);
#endif
static double dn_dsp_reduce4(const double *a,const double *b,size_t n,int op){
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
    int p=dn_cpu_profile();
    if(n>=8 && p==4)return dn_dsp_reduce4_avx512(a,b,n,op);
    if(n>=4 && p>=3 && __builtin_cpu_supports("avx2"))return dn_dsp_reduce4_avx(a,b,n,op);
    if(n>=4 && p>=2)return dn_dsp_reduce4_sse(a,b,n,op);
#endif
    return dn_dsp_reduce4_scalar(a,b,n,op);
}
static double dn_dsp_sum_f64(const double *a,size_t al,size_t ao,size_t n){
    dn_range(ao,n,al);if(!n)return 0.0;
    return dn_dsp_reduce4(a+ao,NULL,n,0);
}
static double dn_dsp_dot_f64(const double *a,size_t al,size_t ao,const double *b,size_t bl,size_t bo,size_t n){
    dn_range(ao,n,al);dn_range(bo,n,bl);if(!n)return 0.0;
    return dn_dsp_reduce4(a+ao,b+bo,n,1);
}
static double dn_dsp_fir_symmetric_f64(const double *a,size_t al,size_t ao,const double *b,size_t bl,size_t bo,size_t half){
    if(half>(SIZE_MAX-1)/2)dn_fail("range out of bounds");
    dn_range(ao,half+1,al);dn_range(bo,2*half+1,bl);
    a+=ao;b+=bo;
    if(!half)return a[0]*b[0];
    return dn_dsp_reduce4(a,b,half,2)+a[half]*b[half];
}

static _Atomic uint64_t dn_next_thread=1;
static DN_TLS uint64_t dn_thread;
static uint64_t dn_thread_id(void){if(!dn_thread){dn_thread=atomic_fetch_add_explicit(&dn_next_thread,1,memory_order_relaxed);if(!dn_thread)dn_fail("thread identity exhausted");}return dn_thread;}
static void dn_check_thread(uint64_t owner){if(owner!=dn_thread_id())dn_fail("resource belongs to another thread");}

static __attribute__((noinline)) void dn_tls_touch(void *p){__asm__ __volatile__(""::"r"(p):"memory");}
DN_EXPORT uint64_t dlm_native_thread_init(void){dn_tls_touch(&dn_current);dn_tls_touch(&dn_foreign_context);dn_tls_touch(&dn_foreign_unwind);dn_tls_touch(&dn_error);dn_tls_touch(&dn_allocations);dn_tls_touch(&dn_frees);dn_tls_touch(&dn_thread);fenv_t fp;fegetenv(&fp);dn_fp_default();(void)dn_cpu_profile();uint64_t id=dn_thread_id();fesetenv(&fp);dn_error=NULL;return id;}

static uint8_t dn_print_f64(double x){char text[128];if(isnan(x))strcpy(text,"nan");else{snprintf(text,sizeof text,"%.17g",x);const char *point=localeconv()->decimal_point;if(point&&strcmp(point,".")!=0&&*point){char *p=strstr(text,point);if(p){size_t n=strlen(point);*p='.';memmove(p+1,p+n,strlen(p+n)+1);}}}if(puts(text)<0)dn_fail("output failed");return 0;}

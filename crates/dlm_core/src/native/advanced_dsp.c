/* Explicit fused arithmetic and bounded SIMD lookup. No implicit contraction. */
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
#define DN_FMA_VECTOR(S,T,V,W,ATTR,SUFFIX,LOAD,FMA,STORE) \
__attribute__((target(ATTR))) static size_t dn_fma_##S##_##SUFFIX(T *o,const T *a,const T *b,const T *c,size_t n){ \
    size_t i=0;for(;n-i>=W;i+=W){V x=LOAD(a+i),y=LOAD(b+i),z=LOAD(c+i);STORE(o+i,FMA(x,y,z));}return i;}
DN_FMA_VECTOR(f32,float,__m128,4,"avx,fma",v128,_mm_loadu_ps,_mm_fmadd_ps,_mm_storeu_ps)
DN_FMA_VECTOR(f64,double,__m128d,2,"avx,fma",v128,_mm_loadu_pd,_mm_fmadd_pd,_mm_storeu_pd)
DN_FMA_VECTOR(f32,float,__m256,8,"avx,fma",v256,_mm256_loadu_ps,_mm256_fmadd_ps,_mm256_storeu_ps)
DN_FMA_VECTOR(f64,double,__m256d,4,"avx,fma",v256,_mm256_loadu_pd,_mm256_fmadd_pd,_mm256_storeu_pd)
DN_FMA_VECTOR(f32,float,__m512,16,"avx512f",v512,_mm512_loadu_ps,_mm512_fmadd_ps,_mm512_storeu_ps)
DN_FMA_VECTOR(f64,double,__m512d,8,"avx512f",v512,_mm512_loadu_pd,_mm512_fmadd_pd,_mm512_storeu_pd)
#undef DN_FMA_VECTOR
#define DN_FMA_DISPATCH(S,T,F) \
static void dn_simd_fma_##S(T *o,const T *a,const T *b,const T *c,size_t n){ \
    size_t i=0;int p=dn_cpu_profile(); \
    if(p==4)i=dn_fma_##S##_v512(o,a,b,c,n); \
    if(i<n&&p>=3&&__builtin_cpu_supports("fma")&&__builtin_cpu_supports("avx")){ \
        i+=dn_fma_##S##_v256(o+i,a+i,b+i,c+i,n-i); \
        i+=dn_fma_##S##_v128(o+i,a+i,b+i,c+i,n-i); \
    }for(;i<n;i++)o[i]=F(a[i],b[i],c[i]);}
#else
#define DN_FMA_DISPATCH(S,T,F) \
static void dn_simd_fma_##S(T *o,const T *a,const T *b,const T *c,size_t n){for(size_t i=0;i<n;i++)o[i]=F(a[i],b[i],c[i]);}
#endif
DN_FMA_DISPATCH(f32,float,fmaf)
DN_FMA_DISPATCH(f64,double,fma)
#undef DN_FMA_DISPATCH

/* Same four accumulation lanes and final reduction order as the scalar kernel. */
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
__attribute__((target("avx512f"))) static double dn_dsp_reduce4_avx512(const double *a,const double *b,size_t n,int op){
    __m256d sum=_mm256_setzero_pd();size_t i=0;
    for(;n-i>=8;i+=8){
        __m512d x=_mm512_loadu_pd(a+i);
        if(op==1)x=_mm512_mul_pd(x,_mm512_loadu_pd(b+i));
        else if(op==2){
            __m512d r=_mm512_permutexvar_pd(_mm512_set_epi64(0,1,2,3,4,5,6,7),_mm512_loadu_pd(b+2*n-i-7));
            x=_mm512_mul_pd(x,_mm512_add_pd(_mm512_loadu_pd(b+i),r));
        }
        sum=_mm256_add_pd(sum,_mm512_castpd512_pd256(x));
        sum=_mm256_add_pd(sum,_mm512_extractf64x4_pd(x,1));
    }
    double s[4];_mm256_storeu_pd(s,sum);
    for(;i<n;i++){double x=a[i];if(op==1)x*=b[i];else if(op==2)x*=b[i]+b[2*n-i];s[i&3]+=x;}
    return ((s[0]+s[1])+s[2])+s[3];
}
#endif
static float dn_dsp_reduce4_f32_scalar(const float *a,const float *b,size_t n,int op){
    float s[4]={0};for(size_t i=0;i<n;i++){float x=a[i];if(op==1)x*=b[i];else if(op==2)x*=b[i]+b[2*n-i];s[i&3]+=x;}
    return ((s[0]+s[1])+s[2])+s[3];
}
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
#define DN_REDUCE32(SUFFIX,ATTR,V,W,LOAD,MUL,ADD,REVERSE,STORE) \
__attribute__((target(ATTR))) static float dn_dsp_reduce4_f32_##SUFFIX(const float *a,const float *b,size_t n,int op){ \
    __m128 sum=_mm_setzero_ps();size_t i=0; \
    for(;n-i>=W;i+=W){V x=LOAD(a+i);if(op==1)x=MUL(x,LOAD(b+i)); \
        else if(op==2){V r=REVERSE(LOAD(b+2*n-i-(W-1)));x=MUL(x,ADD(LOAD(b+i),r));} \
        float lanes[W];STORE(lanes,x);for(size_t j=0;j<W;j+=4)sum=_mm_add_ps(sum,_mm_loadu_ps(lanes+j));} \
    float s[4];_mm_storeu_ps(s,sum);for(;i<n;i++){float x=a[i];if(op==1)x*=b[i];else if(op==2)x*=b[i]+b[2*n-i];s[i&3]+=x;} \
    return ((s[0]+s[1])+s[2])+s[3];}
#define DN_REV128(x) _mm_shuffle_ps((x),(x),0x1b)
#define DN_REV256(x) _mm256_permutevar8x32_ps((x),_mm256_set_epi32(0,1,2,3,4,5,6,7))
#define DN_REV512(x) _mm512_permutexvar_ps(_mm512_set_epi32(0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15),(x))
DN_REDUCE32(sse,"sse2",__m128,4,_mm_loadu_ps,_mm_mul_ps,_mm_add_ps,DN_REV128,_mm_storeu_ps)
DN_REDUCE32(avx,"avx2",__m256,8,_mm256_loadu_ps,_mm256_mul_ps,_mm256_add_ps,DN_REV256,_mm256_storeu_ps)
DN_REDUCE32(avx512,"avx512f",__m512,16,_mm512_loadu_ps,_mm512_mul_ps,_mm512_add_ps,DN_REV512,_mm512_storeu_ps)
#undef DN_REV128
#undef DN_REV256
#undef DN_REV512
#undef DN_REDUCE32
#endif
static float dn_dsp_reduce4_f32(const float *a,const float *b,size_t n,int op){
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
    int p=dn_cpu_profile();if(n>=16&&p==4)return dn_dsp_reduce4_f32_avx512(a,b,n,op);
    if(n>=8&&p>=3&&__builtin_cpu_supports("avx2"))return dn_dsp_reduce4_f32_avx(a,b,n,op);
    if(n>=4&&p>=2)return dn_dsp_reduce4_f32_sse(a,b,n,op);
#endif
    return dn_dsp_reduce4_f32_scalar(a,b,n,op);
}
static float dn_dsp_sum_f32(const float *a,size_t al,size_t ao,size_t n){
    dn_range(ao,n,al);if(!n)return 0.0f;return dn_dsp_reduce4_f32(a+ao,NULL,n,0);
}
static float dn_dsp_dot_f32(const float *a,size_t al,size_t ao,const float *b,size_t bl,size_t bo,size_t n){
    dn_range(ao,n,al);dn_range(bo,n,bl);if(!n)return 0.0f;return dn_dsp_reduce4_f32(a+ao,b+bo,n,1);
}
static float dn_dsp_fir_symmetric_f32(const float *a,size_t al,size_t ao,const float *b,size_t bl,size_t bo,size_t half){
    if(half>(SIZE_MAX-1)/2)dn_fail("range out of bounds");dn_range(ao,half+1,al);dn_range(bo,2*half+1,bl);
    a+=ao;b+=bo;if(!half)return a[0]*b[0];return dn_dsp_reduce4_f32(a,b,half,2)+a[half]*b[half];
}

/* LUT coordinates are fractional sample indices, inclusive of the last entry.
   Validate every lane before any gather; exact integer coordinates read one value. */
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
__attribute__((target("avx2"))) static size_t dn_lut_f32_avx(float *o,const float *t,const int32_t *a,const int32_t *b,const float *f,size_t n){
    size_t i=0;for(;n-i>=8;i+=8){
        __m256 x=_mm256_i32gather_ps(t,_mm256_loadu_si256((const __m256i*)(a+i)),4);
        __m256 y=_mm256_i32gather_ps(t,_mm256_loadu_si256((const __m256i*)(b+i)),4),w=_mm256_loadu_ps(f+i);
        __m256 m=_mm256_cmp_ps(w,_mm256_setzero_ps(),_CMP_NEQ_OQ);
        __m256 active_x=_mm256_and_ps(x,m),active_y=_mm256_and_ps(y,m);
        __m256 z=_mm256_add_ps(active_x,_mm256_mul_ps(w,_mm256_sub_ps(active_y,active_x)));
        _mm256_storeu_ps(o+i,_mm256_blendv_ps(x,z,m));
    }return i;
}
__attribute__((target("avx2"))) static size_t dn_lut_f64_avx(double *o,const double *t,const int32_t *a,const int32_t *b,const double *f,size_t n){
    size_t i=0;for(;n-i>=4;i+=4){
        __m256d x=_mm256_i32gather_pd(t,_mm_loadu_si128((const __m128i*)(a+i)),8);
        __m256d y=_mm256_i32gather_pd(t,_mm_loadu_si128((const __m128i*)(b+i)),8),w=_mm256_loadu_pd(f+i);
        __m256d m=_mm256_cmp_pd(w,_mm256_setzero_pd(),_CMP_NEQ_OQ);
        __m256d active_x=_mm256_and_pd(x,m),active_y=_mm256_and_pd(y,m);
        __m256d z=_mm256_add_pd(active_x,_mm256_mul_pd(w,_mm256_sub_pd(active_y,active_x)));
        _mm256_storeu_pd(o+i,_mm256_blendv_pd(x,z,m));
    }return i;
}
__attribute__((target("avx512f"))) static size_t dn_lut_f32_avx512(float *o,const float *t,const int32_t *a,const int32_t *b,const float *f,size_t n){
    size_t i=0;for(;n-i>=16;i+=16){
        __m512 x=_mm512_i32gather_ps(_mm512_loadu_si512(a+i),t,4),y=_mm512_i32gather_ps(_mm512_loadu_si512(b+i),t,4),w=_mm512_loadu_ps(f+i);
        __mmask16 m=_mm512_cmp_ps_mask(w,_mm512_setzero_ps(),_CMP_NEQ_OQ);
        __m512 d=_mm512_maskz_sub_ps(m,y,x),v=_mm512_maskz_mul_ps(m,w,d);
        _mm512_storeu_ps(o+i,_mm512_mask_add_ps(x,m,x,v));
    }return i;
}
__attribute__((target("avx512f"))) static size_t dn_lut_f64_avx512(double *o,const double *t,const int32_t *a,const int32_t *b,const double *f,size_t n){
    size_t i=0;for(;n-i>=8;i+=8){
        __m512d x=_mm512_i32gather_pd(_mm256_loadu_si256((const __m256i*)(a+i)),t,8),y=_mm512_i32gather_pd(_mm256_loadu_si256((const __m256i*)(b+i)),t,8),w=_mm512_loadu_pd(f+i);
        __mmask8 m=_mm512_cmp_pd_mask(w,_mm512_setzero_pd(),_CMP_NEQ_OQ);
        __m512d d=_mm512_maskz_sub_pd(m,y,x),v=_mm512_maskz_mul_pd(m,w,d);
        _mm512_storeu_pd(o+i,_mm512_mask_add_pd(x,m,x,v));
    }return i;
}
#define DN_LUT_DISPATCH(S) \
    int p=dn_cpu_profile();if(p==4)i=dn_lut_##S##_avx512(o,t,a,b,f,n); \
    if(i<n&&p>=3&&__builtin_cpu_supports("avx2"))i+=dn_lut_##S##_avx(o+i,t,a+i,b+i,f+i,n-i);
#else
#define DN_LUT_DISPATCH(S)
#endif
#define DN_LUT(S,T) \
static void dn_simd_lut_##S(T *o,const T *t,size_t len,const T *pos,size_t n){ \
    if(!len||len>(size_t)INT32_MAX||n>16)dn_fail("invalid SIMD LUT size"); \
    int32_t a[16],b[16];T f[16]; \
    for(size_t j=0;j<n;j++){double p=(double)pos[j];if(!isfinite(p)||p<0.0||p>(double)(len-1))dn_fail("LUT coordinate out of bounds"); \
        a[j]=(int32_t)p;f[j]=(T)(p-(double)a[j]);b[j]=f[j]==(T)0?a[j]:a[j]+1;} \
    size_t i=0;DN_LUT_DISPATCH(S) \
    for(;i<n;i++){T x=t[a[i]];o[i]=f[i]==(T)0?x:x+f[i]*(t[b[i]]-x);} }
DN_LUT(f32,float)
DN_LUT(f64,double)
#undef DN_LUT
#undef DN_LUT_DISPATCH

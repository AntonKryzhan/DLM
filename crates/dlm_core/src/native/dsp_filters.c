/* Native real-time filters: validate all ranges before modifying output or FP state. */
static void dn_dsp_disjoint(const void *a,size_t an,const void *b,size_t bn,size_t width){
    if(!an||!bn)return;
    size_t x=dn_size(an,width),y=dn_size(bn,width);
    uintptr_t p=(uintptr_t)a,q=(uintptr_t)b;
    if(p<=q?q-p<x:p-q<y)dn_fail("DSP buffers overlap");
}
static unsigned dn_dsp_fp_enter(bool flush){
#if DN_X86
    unsigned saved=_mm_getcsr();
    _mm_setcsr(flush?(saved|0x9fc0U):(saved&~0x8040U));
    return saved;
#else
    (void)flush;return 0;
#endif
}
static void dn_dsp_fp_leave(unsigned saved){
#if DN_X86
    _mm_setcsr(saved);
#else
    (void)saved;
#endif
}
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
#define DN_POLYPHASE_SELECT(P,S,W512,W256) \
    int profile=dn_cpu_profile(); \
    if(profile==4&&taps>=W512)reduce=P##_avx512; \
    else if(profile>=3&&taps>=W256&&__builtin_cpu_supports("avx2"))reduce=P##_avx; \
    else if(profile>=2&&taps>=4)reduce=P##_sse;
#else
#define DN_POLYPHASE_SELECT(P,S,W512,W256)
#endif
#define DN_POLYPHASE(S,T,P,W512,W256) \
static size_t dn_dsp_polyphase_block_##S(const T *in,size_t il,const T *coef,size_t cl,T *out,size_t ol,size_t off,size_t phases,size_t taps,size_t pos,size_t step,size_t count,bool flush){ \
    if(!phases||!taps||!step)dn_fail("invalid DSP resampling geometry"); \
    dn_range(0,dn_size(phases,taps),cl);dn_range(off,count,ol); \
    if(count>(SIZE_MAX-pos)/step)dn_fail("DSP position overflow"); \
    if(!count)return pos; \
    dn_range((pos+(count-1)*step)/phases,taps,il); \
    dn_dsp_disjoint(out+off,count,in,il,sizeof(T));dn_dsp_disjoint(out+off,count,coef,cl,sizeof(T)); \
    T (*reduce)(const T*,const T*,size_t,int)=P##_scalar;DN_POLYPHASE_SELECT(P,S,W512,W256) \
    unsigned saved=dn_dsp_fp_enter(flush); \
    for(size_t i=0;i<count;i++,pos+=step)out[off+i]=reduce(coef+(pos%phases)*taps,in+pos/phases,taps,1); \
    dn_dsp_fp_leave(saved);return pos; \
}
DN_POLYPHASE(f32,float,dn_dsp_reduce4_f32,16,8)
DN_POLYPHASE(f64,double,dn_dsp_reduce4,8,4)
#undef DN_POLYPHASE
#undef DN_POLYPHASE_SELECT

/* Transposed direct form II. Coefficients [b0,b1,b2,a1,a2] per section;
   state [z1 for all channels, z2 for all channels] per section. */
#define DN_BIQUAD_SCALAR(S,T) \
static void dn_biquad_##S##_scalar(T *restrict data,T *restrict state,const T *restrict c,size_t frames,size_t channels,size_t first){ \
    for(size_t ch=first;ch<channels;ch++){T z1=state[ch],z2=state[channels+ch]; \
        for(size_t f=0;f<frames;f++){T *p=data+f*channels+ch;T x=*p,y=c[0]*x+z1; \
            z1=(c[1]*x-c[3]*y)+z2;z2=c[2]*x-c[4]*y;*p=y;} \
        state[ch]=z1;state[channels+ch]=z2;} \
}
DN_BIQUAD_SCALAR(f32,float)
DN_BIQUAD_SCALAR(f64,double)
#undef DN_BIQUAD_SCALAR
#if DN_X86 && (defined(__GNUC__) || defined(__clang__))
#define DN_BIQUAD_VECTOR(S,T,V,W,ATTR,SUFFIX,LOAD,STORE,SPLAT,MUL,ADD,SUB) \
__attribute__((target(ATTR))) static size_t dn_biquad_##S##_##SUFFIX(T *restrict data,T *restrict state,const T *restrict c,size_t frames,size_t channels,size_t first){ \
    V b0=SPLAT(c[0]),b1=SPLAT(c[1]),b2=SPLAT(c[2]),a1=SPLAT(c[3]),a2=SPLAT(c[4]);size_t ch=first; \
    for(;channels-ch>=W;ch+=W){V z1=LOAD(state+ch),z2=LOAD(state+channels+ch); \
        for(size_t f=0;f<frames;f++){T *p=data+f*channels+ch;V x=LOAD(p),y=ADD(MUL(b0,x),z1); \
            z1=ADD(SUB(MUL(b1,x),MUL(a1,y)),z2);z2=SUB(MUL(b2,x),MUL(a2,y));STORE(p,y);} \
        STORE(state+ch,z1);STORE(state+channels+ch,z2);}return ch; \
}
DN_BIQUAD_VECTOR(f32,float,__m128,4,"sse2",sse,_mm_loadu_ps,_mm_storeu_ps,_mm_set1_ps,_mm_mul_ps,_mm_add_ps,_mm_sub_ps)
DN_BIQUAD_VECTOR(f64,double,__m128d,2,"sse2",sse,_mm_loadu_pd,_mm_storeu_pd,_mm_set1_pd,_mm_mul_pd,_mm_add_pd,_mm_sub_pd)
DN_BIQUAD_VECTOR(f32,float,__m256,8,"avx2",avx,_mm256_loadu_ps,_mm256_storeu_ps,_mm256_set1_ps,_mm256_mul_ps,_mm256_add_ps,_mm256_sub_ps)
DN_BIQUAD_VECTOR(f64,double,__m256d,4,"avx2",avx,_mm256_loadu_pd,_mm256_storeu_pd,_mm256_set1_pd,_mm256_mul_pd,_mm256_add_pd,_mm256_sub_pd)
DN_BIQUAD_VECTOR(f32,float,__m512,16,"avx512f",avx512,_mm512_loadu_ps,_mm512_storeu_ps,_mm512_set1_ps,_mm512_mul_ps,_mm512_add_ps,_mm512_sub_ps)
DN_BIQUAD_VECTOR(f64,double,__m512d,8,"avx512f",avx512,_mm512_loadu_pd,_mm512_storeu_pd,_mm512_set1_pd,_mm512_mul_pd,_mm512_add_pd,_mm512_sub_pd)
#undef DN_BIQUAD_VECTOR
#define DN_BIQUAD_DISPATCH(S) \
    if(profile==4)ch=dn_biquad_##S##_avx512(data,state,c,frames,channels,ch); \
    if(profile>=3&&__builtin_cpu_supports("avx2"))ch=dn_biquad_##S##_avx(data,state,c,frames,channels,ch); \
    if(profile>=2)ch=dn_biquad_##S##_sse(data,state,c,frames,channels,ch);
#else
#define DN_BIQUAD_DISPATCH(S)
#endif
#define DN_BIQUAD_BANK(S,T) \
static void dn_dsp_biquad_bank_##S(T *data,size_t dl,T *state,size_t sl,const T *coef,size_t cl,size_t frames,size_t channels,size_t sections,bool flush){ \
    if(!channels)dn_fail("invalid DSP channel count"); \
    if(!frames||!sections)return; \
    size_t samples=dn_size(frames,channels),stride=dn_size(2,channels),states=dn_size(sections,stride),coeffs=dn_size(sections,5); \
    dn_range(0,samples,dl);dn_range(0,states,sl);dn_range(0,coeffs,cl); \
    dn_dsp_disjoint(data,samples,state,states,sizeof(T));dn_dsp_disjoint(data,samples,coef,coeffs,sizeof(T));dn_dsp_disjoint(state,states,coef,coeffs,sizeof(T)); \
    int profile=dn_cpu_profile();unsigned saved=dn_dsp_fp_enter(flush); \
    for(size_t s=0;s<sections;s++){size_t ch=0;T *base=state+s*stride;const T *c=coef+s*5; \
        /* Vector kernels retain per-channel state in registers over the block. */ \
        dn_biquad_##S##_section(data,base,c,frames,channels,profile,ch);} \
    dn_dsp_fp_leave(saved); \
}
#define DN_BIQUAD_SECTION(S,T) \
static void dn_biquad_##S##_section(T *restrict data,T *restrict state,const T *restrict c,size_t frames,size_t channels,int profile,size_t ch){ \
    DN_BIQUAD_DISPATCH(S) dn_biquad_##S##_scalar(data,state,c,frames,channels,ch); \
}
DN_BIQUAD_SECTION(f32,float)
DN_BIQUAD_SECTION(f64,double)
DN_BIQUAD_BANK(f32,float)
DN_BIQUAD_BANK(f64,double)
#undef DN_BIQUAD_SECTION
#undef DN_BIQUAD_BANK
#undef DN_BIQUAD_DISPATCH
